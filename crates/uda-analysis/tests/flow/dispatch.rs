use super::*;

fn virtual_image(legacy: bool) -> Vec<u8> {
    let tmp = tempfile::tempdir().unwrap();
    let image = tmp.path().join("virtual.dylib");
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/virtual.cpp");
    let mut cmd = Command::new("cc");
    cmd.args(["-arch", "arm64", "-O2", "-dynamiclib", "-fno-rtti"]);
    cmd.arg(if legacy {
        "-Wl,-no_fixup_chains"
    } else {
        "-Wl,-fixup_chains"
    });
    assert!(
        cmd.arg(path)
            .arg("-o")
            .arg(&image)
            .status()
            .unwrap()
            .success()
    );
    fs::read(image).unwrap()
}

#[test]
fn virtual_calls_remain_specific_to_each_receiver() {
    for legacy in [false, true] {
        let bytes = virtual_image(legacy);
        let image = Image::parse(&bytes).unwrap();
        let s = Session::new(&image).unwrap();
        let addr = |n| s.resolve(Some(n)).unwrap();
        let apply = addr("_apply");
        let both = addr("_both");
        let generic = s.decompile(apply).unwrap();
        assert_eq!(generic.call_inputs[0].table_offset, Some(8));
        assert!(generic.call_inputs[0].partial && generic.call_inputs[0].target.is_none());
        let combined = s.trace(both, 6, 32, false).unwrap();
        assert_eq!(
            combined
                .edges
                .iter()
                .filter(|e| e.caller == apply && e.inferred)
                .count(),
            2
        );
        assert!(
            s.decompile_in_trace(&combined, apply).unwrap().call_inputs[0]
                .target
                .is_none()
        );
        for (idx, name) in ["_run", "_other"].into_iter().enumerate() {
            let start = addr(name);
            let trace = s.trace(start, 6, 32, false).unwrap();
            let site = trace.edges.iter().find(|e| e.caller == apply).unwrap();
            let target = site.target.unwrap();
            assert_eq!(target, addr(["Box::second", "Cone::second"][idx]));
            assert_eq!(
                target,
                addr(["__ZNK3Box6secondEl", "__ZNK4Cone6secondEl"][idx])
            );
            assert!(s.resolve(Some("second")).is_err());
            assert!(s.function(target).name.contains(["Box", "Cone"][idx]));
            assert!(s.function(target).name.contains("second"));
            let reverse = s.trace(target, 6, 32, true).unwrap();
            assert!(reverse.nodes.iter().any(|f| f.address == start));
            assert!(
                !reverse
                    .nodes
                    .iter()
                    .any(|f| f.address == addr(["_other", "_run"][idx]))
            );
            assert_eq!(reverse.edges.iter().filter(|e| e.caller == both).count(), 1);
            let mut filtered = s.trace(both, 6, 32, false).unwrap();
            filtered.restrict_to(target).unwrap();
            let sources: Vec<_> = filtered.edges.iter().filter(|e| e.caller == both).collect();
            assert_eq!(sources.len(), 1);
            assert_eq!(sources[0].address, combined.edges[idx].address);
            assert_eq!(
                s.decompile_in_trace(&filtered, apply).unwrap().call_inputs[0].target,
                Some(target)
            );
            let mut programs = BTreeMap::new();
            for f in &trace.nodes {
                let d = s.decompile_in_trace(&trace, f.address).unwrap();
                assert!(d.call_inputs.iter().all(|c| !c.partial), "{}", d.pseudocode);
                programs.insert(f.address, d.ssa.unwrap());
            }
            let d = s.decompile(start).unwrap();
            let object = d.call_inputs[0].arguments.as_ref().unwrap()[0]
                .value
                .unwrap();
            let table = image.table_pointer(object).unwrap();
            let mut mem = interpreter::Memory::new();
            interpreter::store(&mut mem, object, 64, table);
            interpreter::store(&mut mem, table + 8, 64, target);
            for v in (0..64u64).chain([1 << 63, u64::MAX]) {
                let expected = if idx == 0 {
                    v.wrapping_mul(3).wrapping_add(1)
                } else {
                    v.wrapping_sub(1)
                };
                assert_eq!(
                    interpreter::run(&programs, start, &[v], &mut mem, 0),
                    expected
                );
            }
        }
        assert!(s.decompile(apply).unwrap().call_inputs[0].partial);
    }
}

#[test]
fn callback_forwarding_preserves_disagreement() {
    let src = r#"
.text
.globl _first
_first:
    add x0,x1,#5
    ret
.globl _second
_second:
    add x0,x1,x2
    ret
.globl _relay
_relay:
    br x0
.globl _call
_call:
    adrp x0,_first@PAGE
    add x0,x0,_first@PAGEOFF
    b _relay
.globl _mixed
_mixed:
    stp x29,x30,[sp,#-16]!
    adrp x0,_first@PAGE
    add x0,x0,_first@PAGEOFF
    bl _relay
    adrp x0,_second@PAGE
    add x0,x0,_second@PAGEOFF
    bl _relay
    ldp x29,x30,[sp],#16
    ret
"#;
    let d = signature_case(src, "_call");
    assert!(!d.call_inputs[0].partial, "{}", d.pseudocode);
    assert_eq!(d.call_inputs[0].arguments.as_ref().unwrap().len(), 2);
    let d = signature_case(src, "_mixed");
    assert!(d.call_inputs.iter().all(|c| c.partial), "{}", d.pseudocode);
    // Preserve both sets of reads even though the wrapper as a whole
    // cannot have a single closed register signature.
    let counts = d
        .call_inputs
        .iter()
        .map(|c| c.arguments.as_ref().unwrap().len())
        .collect::<Vec<_>>();
    assert_eq!(counts, [2, 3], "{}", d.pseudocode);
    assert!(d.call_inputs.iter().all(|c| c.site_evidence.is_some()));
    assert!(d.inputs.contains(&"x1".to_string()));
    assert!(!d.inputs.contains(&"x2".to_string()));
    let unknown = src.replace(
        "    adrp x0,_second@PAGE\n    add x0,x0,_second@PAGEOFF",
        "    mov x0,x19",
    );
    let mixed = signature_case(&unknown, "_mixed");
    assert_eq!(mixed.call_inputs[0].arguments.as_ref().unwrap().len(), 2);
    assert!(mixed.call_inputs[1].site_evidence.is_none());
    assert!(mixed.call_inputs[1].partial);
}

#[test]
fn bind_slots_and_non_relocated_words_never_become_local_methods() {
    let mut bytes = virtual_image(false);
    let image = Image::parse(&bytes).unwrap();
    let s = Session::new(&image).unwrap();
    let run = s.resolve(Some("_run")).unwrap();
    let object = s.decompile(run).unwrap().call_inputs[0]
        .arguments
        .as_ref()
        .unwrap()[0]
        .value
        .unwrap();
    let slot = image.table_pointer(object).unwrap() + 8;
    let section = image
        .info()
        .sections
        .iter()
        .find(|a| a.address <= slot && slot - a.address < a.size)
        .unwrap();
    let offset = (section.file_offset.unwrap() + slot - section.address) as usize;
    bytes[offset + 7] |= 128;
    let image = Image::parse(&bytes).unwrap();
    assert!(image.table_pointer(slot).is_none());
    let s = Session::new(&image).unwrap();
    let trace = s.trace(run, 5, 16, false).unwrap();
    assert!(!trace.edges.iter().any(|e| e.inferred));
    assert!(trace.edges.iter().any(|e| e.target.is_none()));
}

const SPILLED_CALLBACK: &str = r#"
.text
.globl _add
_add:
    add x0,x1,x2
    ret
.globl _other
_other:
    sub x0,x1,x2
    ret
.globl _relay
_relay:
    sub sp,sp,#32
    stp x29,x30,[sp,#16]
    add x29,sp,#16
    str x0,[sp,#8]
    ldur x9,[x29,#-8]
    blr x9
    ldp x29,x30,[sp,#16]
    add sp,sp,#32
    ret
.globl _run
_run:
    adrp x0,_add@PAGE
    add x0,x0,_add@PAGEOFF
    b _relay
"#;

#[test]
fn stack_callback_proof_is_context_specific() {
    let bytes = compile(SPILLED_CALLBACK, "arm64");
    let image = Image::parse(&bytes).unwrap();
    let s = Session::new(&image).unwrap();
    let addr = |n| s.resolve(Some(n)).unwrap();
    let d = s.decompile(addr("_run")).unwrap();
    let c = &d.call_inputs[0];
    assert!(!c.partial, "{}", d.pseudocode);
    assert_eq!(c.arguments.as_ref().unwrap().len(), 3);
    let trace = s.trace(addr("_run"), 5, 24, false).unwrap();
    let relay = s.decompile_in_trace(&trace, addr("_relay")).unwrap();
    assert_eq!(relay.call_inputs[0].target, Some(addr("_add")));
    assert!(!relay.call_inputs[0].partial);
    assert_eq!(
        s.decompile(addr("_relay")).unwrap().call_inputs[0].target,
        None
    );
}

#[test]
fn spills_require_all_paths_and_live_unmodified_storage() {
    for extra in [
        "strb w1,[sp,#11]",
        "str x2,[x1]",
        "bl _other",
        "add sp,sp,#32\n sub sp,sp,#32",
        "cbz x1,Lskip\n str x2,[sp,#8]\nLskip:",
    ] {
        let src = SPILLED_CALLBACK.replace("    ldur x9", &format!("    {extra}\n    ldur x9"));
        let bytes = compile(&src, "arm64");
        let image = Image::parse(&bytes).unwrap();
        let s = Session::new(&image).unwrap();
        let root = s.resolve(Some("_run")).unwrap();
        let trace = s.trace(root, 5, 24, false).unwrap();
        let d = s
            .decompile_in_trace(&trace, s.resolve(Some("_relay")).unwrap())
            .unwrap();
        let site = d.call_inputs.last().unwrap();
        assert!(
            site.partial && site.target.is_none(),
            "{extra} {}",
            d.pseudocode
        );
    }
}

#[test]
fn each_forwarding_branch_uses_its_own_live_arguments() {
    let src = SPILLED_CALLBACK.replace(
        "    str x0,[sp,#8]\n    ldur x9,[x29,#-8]\n    blr x9",
        "
    cbz x1,Lalternate
    mov x2,#99
    blr x0
    b Ldone
Lalternate:
    bl _helper
Ldone:",
    ) + "
.globl _helper
_helper:
    add x0,x1,x3
    ret
";
    let d = signature_case(&src, "_run");
    let c = &d.call_inputs[0];
    assert!(!c.partial, "{}", d.pseudocode);
    assert_eq!(
        c.arguments
            .as_ref()
            .unwrap()
            .iter()
            .map(|a| a.register)
            .collect::<Vec<_>>(),
        ["x0", "x1", "x3"]
    );
}

const RECORD_CALLBACK: &str = r#"
.text
.globl _value
_value:
    add x0,x1,x2
    ret
.globl _invoke
_invoke:
    ldr x8,[x0,#8]
    br x8
.globl _forward_record
_forward_record:
    add x0,x0,#8
    b _invoke
.globl _construct
_construct:
    sub sp,sp,#48
    stp x29,x30,[sp,#32]
    add x29,sp,#32
    adrp x9,_value@PAGE
    add x9,x9,_value@PAGEOFF
    str x9,[sp,#16]
    mov x0,sp
    bl _forward_record
    ldp x29,x30,[sp,#32]
    add sp,sp,#48
    ret
"#;

#[test]
fn callback_record_crosses_wrapper_and_keeps_offset() {
    for (extra, resolved) in [
        ("", true),
        ("str w1,[sp,#24]", true),
        ("strb w1,[sp,#19]", false),
        ("str x2,[x1]", false),
    ] {
        let src = RECORD_CALLBACK.replace("    mov x0,sp", &format!("    {extra}\n    mov x0,sp"));
        let bytes = compile(&src, "arm64");
        let image = Image::parse(&bytes).unwrap();
        let s = Session::new(&image).unwrap();
        let addr = |n| s.resolve(Some(n)).unwrap();
        let trace = s.trace(addr("_construct"), 6, 32, false).unwrap();
        assert_eq!(
            trace.edges.iter().any(|e| e.caller == addr("_invoke")
                && e.target == Some(addr("_value"))
                && e.inferred),
            resolved,
            "{extra}"
        );
        let d = s.decompile(addr("_construct")).unwrap();
        assert_eq!(
            d.call_inputs[0].partial, !resolved,
            "{extra} {}",
            d.pseudocode
        );
        if resolved {
            assert_eq!(d.call_inputs[0].arguments.as_ref().unwrap().len(), 3);
        }
        assert!(
            !s.graph(addr("_invoke"))
                .unwrap()
                .calls
                .iter()
                .any(|c| c.target.is_some())
        );
    }
}

#[test]
fn callback_offsets_and_setup_require_all_predecessors() {
    let src = r#"
.text
.globl _invoke
_invoke:
    stp x29,x30,[sp,#-16]!
    cbz x0,Lother
    ldr x8,[x3,#24]
    mov x0,#1
    mov x1,#2
    b Ljoin
Lother:
    ldr x9,[x4,#24]
    mov x8,x9
    mov x0,#3
    mov x1,#4
Ljoin:
    blr x8
    ldp x29,x30,[sp],#16
    ret
"#;
    let d = signature_case(src, "_invoke");
    let c = &d.call_inputs[0];
    let load = c.callback_load.as_ref().unwrap();
    assert_eq!(load.offset, 24);
    assert_eq!(load.instructions.len(), 2);
    assert_eq!(c.callback_setup, ["x0", "x1"]);
    assert!(c.partial && c.target.is_none() && c.table_offset.is_none());
    assert!(d.pseudocode.contains("x1? ="), "{}", d.pseudocode);
    let mismatch = signature_case(
        &src.replace("x4,#24", "x4,#32").replace("mov x1,#4", "nop"),
        "_invoke",
    );
    assert!(mismatch.call_inputs[0].callback_load.is_none());
    assert_eq!(mismatch.call_inputs[0].callback_setup, ["x0"]);
}

#[test]
fn returned_function_requires_unanimous_exits() {
    let src = r#"
.text
.globl _f
_f:
    add x0,x0,x1
    ret
.globl _g
_g:
    sub x0,x0,x1
    ret
.globl _get
_get:
    cbz x0,Lalt
    adrp x0,_f@PAGE
    add x0,x0,_f@PAGEOFF
    ret
Lalt:
    adrp x0,_f@PAGE
    add x0,x0,_f@PAGEOFF
    ret
.globl _through
_through:
    b _get
.globl _run
_run:
    stp x29,x30,[sp,#-16]!
    bl _through
    mov x8,x0
    mov x0,#17
    mov x1,#25
    blr x8
    ldp x29,x30,[sp],#16
    ret
"#;
    let bytes = compile(src, "arm64");
    let image = Image::parse(&bytes).unwrap();
    let s = Session::new(&image).unwrap();
    let addr = |name| s.resolve(Some(name)).unwrap();
    let d = s.decompile(addr("_run")).unwrap();
    let c = &d.call_inputs[1];
    assert_eq!(c.target, Some(addr("_f")), "{}", d.pseudocode);
    assert!(!c.partial);
    assert_eq!(c.arguments.as_ref().unwrap().len(), 2);
    let mut programs = BTreeMap::new();
    for name in ["_run", "_through", "_get", "_f"] {
        programs.insert(addr(name), s.decompile(addr(name)).unwrap().ssa.unwrap());
    }
    for x in [0, 1, u64::MAX] {
        assert_eq!(
            interpreter::run(&programs, addr("_run"), &[x], &mut Default::default(), 0),
            42
        );
    }
    let conflict = src.replacen("_f@PAGE", "_g@PAGE", 2);
    let d = signature_case(&conflict, "_run");
    assert!(
        d.call_inputs[1].partial && d.call_inputs[1].target.is_none(),
        "{}",
        d.pseudocode
    );
}

#[test]
fn tentative_literal_requires_agreement_and_keeps_the_call_open() {
    let src = r#"
.text
.globl _print
_print:
    stp x29,x30,[sp,#-16]!
    mov x8,x0
    cbz x1,Lother
    adrp x0,Lmsg@PAGE
    add x0,x0,Lmsg@PAGEOFF
    b Lcall
Lother:
    adrp x0,Lmsg@PAGE
    add x0,x0,Lmsg@PAGEOFF
Lcall:
    mov w1,#7
    blr x8
    ldp x29,x30,[sp],#16
    ret
.section __TEXT,__cstring,cstring_literals
Lmsg: .asciz "count %d"
Lalt: .asciz "other %d"
"#;
    let d = signature_case(src, "_print");
    let c = &d.call_inputs[0];
    assert!(c.partial && c.target.is_none() && c.arguments.is_none());
    assert_eq!(c.possible[1].value, Some(7));
    assert!(
        d.pseudocode.contains("x0? = \"count %d\""),
        "{}",
        d.pseudocode
    );
    let mixed = signature_case(&src.replacen("Lmsg@PAGE", "Lalt@PAGE", 2), "_print");
    assert!(mixed.call_inputs[0].possible[0].literal.is_none());
    assert!(mixed.call_inputs[0].possible[0].value.is_none());
}

#[test]
fn packed_callback_literals_stop_at_the_byte_count() {
    let src = r#"
.text
.globl _send
_send:
    stp x29,x30,[sp,#-16]!
    adrp x1,Ltext@PAGE
    add x1,x1,Ltext@PAGEOFF
    mov w2,#6
    mov x8,x0
    mov x0,x3
    blr x8
    ldp x29,x30,[sp],#16
    ret
.section __TEXT,__const
Ltext: .asciz "Customerror"
"#;
    let d = signature_case(src, "_send");
    assert!(
        d.pseudocode.contains("x1? = \"Custom\""),
        "{}",
        d.pseudocode
    );
    assert!(!d.pseudocode.contains("Customerror"));
    for change in [
        "nop",
        "mov w2,#0",
        "mov w2,#12",
        "mov w2,#4097",
        "mov w3,#6",
    ] {
        let d = signature_case(&src.replace("mov w2,#6", change), "_send");
        assert!(
            d.call_inputs[0].possible[1].literal.is_none(),
            "{change} {}",
            d.pseudocode
        );
    }
}

const NESTED_CALLBACK: &str = r#"
.text
.globl _method
_method:
    add x0,x1,x2
    ret
.globl _invoke
_invoke:
    ldr x9,[x0,#8]
    ldr x9,[x9,#8]
    br x9
.globl _forward
_forward:
    sub sp,sp,#32
    stp x29,x30,[sp,#16]
    add x29,sp,#16
    str x0,[sp]
    ldr x0,[sp]
    bl _invoke
    ldp x29,x30,[sp,#16]
    add sp,sp,#32
    ret
.globl _construct
_construct:
    sub sp,sp,#64
    stp x29,x30,[sp,#48]
    add x29,sp,#48
    adrp x9,_method@PAGE
    add x9,x9,_method@PAGEOFF
    str x9,[sp,#32]
    add x10,sp,#24
    str x10,[sp,#8]
    mov x0,sp
    bl _forward
    ldp x29,x30,[sp,#48]
    add sp,sp,#64
    ret
"#;

#[test]
fn nested_callback_context_survives_a_spilled_receiver() {
    for (extra, expected) in [
        ("", true),
        ("str x2,[sp,#16]", true),
        ("strb w1,[sp,#15]", false),
        ("strb w1,[sp,#38]", false),
        ("str x1,[x2]", false),
        ("cbz x2,Lskip\n str x2,[sp,#8]\nLskip:", false),
        ("add sp,sp,#48\n sub sp,sp,#48", false),
    ] {
        let src = NESTED_CALLBACK.replace("    mov x0,sp", &format!("    {extra}\n    mov x0,sp"));
        let bytes = compile(&src, "arm64");
        let image = Image::parse(&bytes).unwrap();
        let s = Session::new(&image).unwrap();
        let addr = |name| s.resolve(Some(name)).unwrap();
        let trace = s.trace(addr("_construct"), 8, 48, false).unwrap();
        assert_eq!(
            trace.edges.iter().any(|e| e.inferred
                && e.caller == addr("_invoke")
                && e.target == Some(addr("_method"))),
            expected,
            "{extra}"
        );
        let d = s.decompile(addr("_construct")).unwrap();
        assert_eq!(
            !d.call_inputs[0].partial, expected,
            "{extra} {}",
            d.pseudocode
        );
        assert!(
            !s.graph(addr("_invoke"))
                .unwrap()
                .calls
                .iter()
                .any(|c| c.target.is_some())
        );
    }
}

#[test]
fn joined_callbacks_are_candidates_only_and_preserve_argument_pairs() {
    let src = r#"
.text
.globl _first
_first:
    mov x0,#5
    ret
.globl _second
_second:
    mov x0,#6
    ret
.globl _invoke
_invoke:
    mov x8,x0
    br x8
.globl _choose
_choose:
    stp x29,x30,[sp,#-16]!
    cbz w0,Lother
    adrp x0,_first@PAGE
    add x0,x0,_first@PAGEOFF
    b Ljoin
Lother:
    adrp x0,_second@PAGE
    add x0,x0,_second@PAGEOFF
Ljoin:
    blr x0
    ldp x29,x30,[sp],#16
    ret
"#;
    for (setup, forward) in [("blr x0", false), ("mov x1,#0\n bl _invoke", true)] {
        let bytes = compile(&src.replace("blr x0", setup), "arm64");
        let img = Image::parse(&bytes).unwrap();
        let s = Session::new(&img).unwrap();
        let a = |n| s.resolve(Some(n)).unwrap();
        let g = s.graph(a("_choose")).unwrap();
        let mut idx = uda_analysis::DispatchIndex::default();
        let mut targets: Vec<_> = idx
            .observe(&s, &g)
            .into_iter()
            .filter(|c| c.inferred && c.caller == a(if forward { "_invoke" } else { "_choose" }))
            .filter_map(|c| c.target)
            .collect();
        targets.sort();
        assert_eq!(targets, [a("_first"), a("_second")]);
        assert!(idx.observe(&s, &g).is_empty());
        assert!(s.decompile(a("_choose")).unwrap().call_inputs[0].partial);
    }
}

#[test]
fn shallower_dispatch_context_can_expand_after_a_deep_visit() {
    let src = r#"
.text
.globl _deep
_deep:
    adrp x0,_target@PAGE
    add x0,x0,_target@PAGEOFF
    b _a
.globl _short
_short:
    adrp x0,_target@PAGE
    add x0,x0,_target@PAGEOFF
    b _e
.globl _a
_a:
    b _b
.globl _b
_b:
    b _c
.globl _c
_c:
    b _d
.globl _d
_d:
    b _e
.globl _e
_e:
    b _relay
.globl _relay
_relay:
    br x0
.globl _target
_target:
    ret
"#;
    let bytes = compile(src, "arm64");
    let img = Image::parse(&bytes).unwrap();
    let s = Session::new(&img).unwrap();
    let addr = |n| s.resolve(Some(n)).unwrap();
    let mut index = uda_analysis::DispatchIndex::default();
    assert!(
        index
            .observe(&s, &s.graph(addr("_deep")).unwrap())
            .is_empty()
    );
    assert!(
        index
            .observe(&s, &s.graph(addr("_short")).unwrap())
            .iter()
            .any(|site| site.caller == addr("_relay") && site.target == Some(addr("_target")))
    );
}

const INSTALLED: &str = r#"
.text
.globl _install
_install:
    adrp x0,_table@PAGE
    add x0,x0,_table@PAGEOFF
    b _set
.globl _set
_set:
    adrp x8,_global@PAGE
    str x0,[x8,_global@PAGEOFF]
    ret
.globl _get
_get:
    adrp x8,_global@PAGE
    ldr x0,[x8,_global@PAGEOFF]
    ret
.globl _use
_use:
    stp x29,x30,[sp,#-16]!
    bl _get
    ldr x9,[x0,#8]
    mov x0,#42
    blr x9
    ldp x29,x30,[sp],#16
    ret
.globl _method
_method:
    add x0,x0,#1
    ret
.section __DATA_CONST,__const
.p2align 3
_table:
    .quad _method
    .quad _method
.data
.p2align 3
_global:
    .quad 0
"#;

#[test]
fn installed_table_remains_dynamic() {
    let d = signature_case(INSTALLED, "_use");
    let c = &d.call_inputs[1];
    assert_eq!(c.candidates.len(), 1, "{}", d.pseudocode);
    assert!(c.target.is_none() && !c.partial, "{}", d.pseudocode);
    assert_eq!(c.arguments.as_ref().unwrap()[0].register, "x0");
    assert!(d.pseudocode.contains("possible targets"));
    for source in [
        INSTALLED.replace("add x0,x0,#1", "add x0,x0,x1"),
        INSTALLED.replace("mov x0,#42", "str x2,[sp]\n    mov x0,#42"),
        INSTALLED.replace("add x0,x0,#1", "ldr x0,[sp]"),
    ] {
        let d = signature_case(&source, "_use");
        let c = &d.call_inputs[1];
        assert!(c.partial && c.target.is_none(), "{}", d.pseudocode);
    }
    let d = signature_case(&INSTALLED.replace("str x0,[x8", "str x1,[x8"), "_use");
    assert!(d.call_inputs[1].candidates.is_empty());
}

#[test]
fn slice_bound_needs_bytes_and_clobbers() {
    let src = r#"
.text
.globl _reset
_reset:
    mov x0,#1
    ret
.globl _invoke
_invoke:
    stp x19,x30,[sp,#-16]!
    mov x19,x0
    bl _reset
    ldr x8,[x19,#24]
    mov x0,x19
    adrp x1,_chars@PAGE
    add x1,x1,_chars@PAGEOFF
    mov x2,#3
    blr x8
    ldp x19,x30,[sp],#16
    ret
.section __TEXT,__const
_chars:
    .ascii "abcde"
"#;
    let d = signature_case(src, "_invoke");
    let c = d.call_inputs.last().unwrap();
    assert!(
        c.target.is_none() && !c.partial && d.pseudocode.contains("\"abc\""),
        "{}",
        d.pseudocode
    );
    for source in [
        src.replace("    bl _reset", "    nop"),
        src.replace("mov x2,#3", "mov x2,x19"),
        src.replace("mov x2,#3", "mov x2,#3\n    mov x3,#9"),
        src.replace("abcde", "a\\000cde"),
    ] {
        let d = signature_case(&source, "_invoke");
        assert!(d.call_inputs.last().unwrap().partial, "{}", d.pseudocode);
    }
}

#[test]
fn guarded_cleanup_requires_matching_table_and_receiver() {
    let src = r#"
.text
.globl _release
_release:
    ret
.globl _drop
_drop:
    stp x29,x30,[sp,#-32]!
    stp x19,x20,[sp,#16]
    mov x20,x1
    mov x19,x0
    ldr x8,[x1]
    cbz x8,Lsize
    mov x0,x19
    blr x8
Lsize:
    ldr x1,[x20,#8]
    cbz x1,Ldone
    ldr x2,[x20,#16]
    mov x0,x19
    bl _release
Ldone:
    ldp x19,x20,[sp,#16]
    ldp x29,x30,[sp],#32
    ret
"#;
    let d = signature_case(src, "_drop");
    let c = &d.call_inputs[0];
    assert!(
        !c.partial && c.target.is_none() && c.arguments.as_ref().unwrap().len() == 1,
        "{}",
        d.pseudocode
    );
    for source in [
        src.replace("cbz x8", "cbz x7"),
        src.replace("[x20,#16]", "[x20,#24]"),
        src.replace("mov x20,x1", "mov x20,x2"),
        src.replacen("mov x0,x19", "mov x0,x21", 1),
        src.replace("cbz x1", "cbnz x1"),
    ] {
        let d = signature_case(&source, "_drop");
        assert!(d.call_inputs[0].partial, "{}", d.pseudocode);
    }
}

#[test]
fn conflicting_installations_do_not_share_a_signature() {
    let extra = r#"
.text
.globl _another
_another:
    adrp x0,_other_table@PAGE
    add x0,x0,_other_table@PAGEOFF
    b _set
.globl _binary
_binary:
    add x0,x0,x1
    ret
.section __DATA_CONST,__const
.p2align 3
_other_table:
    .quad _method
    .quad _binary
"#;
    let d = signature_case(&format!("{INSTALLED}{extra}"), "_use");
    let c = &d.call_inputs[1];
    assert!(c.partial && c.target.is_none() && c.arguments.is_none());
    assert_eq!(c.candidates.len(), 2, "{}", d.pseudocode);
    assert!(c.candidates[0] < c.candidates[1]);
}

#[test]
fn local_candidate_windows_never_close_the_signature() {
    let mut src = String::from(
        r#"
.text
.p2align 12
.globl _root
_root:
    adrp x0,_unary@PAGE
    add x0,x0,_unary@PAGEOFF
    b _callback
.globl _callback
_callback:
    stp x29,x30,[sp,#-16]!
    mov x9,x0
    mov x0,#4
    blr x9
    ldp x29,x30,[sp],#16
    ret
.globl _unary
_unary:
    add x0,x0,#1
    ret
.p2align 12
"#,
    );
    for n in 0..1025 {
        src.push_str(&format!(".globl _padding{n}\n_padding{n}:\n    ret\n"));
    }
    let d = signature_case(&src, "_callback");
    let c = &d.call_inputs[0];
    assert!(
        c.partial && c.target.is_none() && c.arguments.is_none(),
        "{}",
        d.pseudocode
    );
    assert_eq!(c.candidates.len(), 1);
}

#[test]
fn installed_getter_crosses_loop_and_saved_register_copy() {
    let source = INSTALLED
        .replace(
            "    ldr x9,[x0,#8]",
            "    mov x19,x0\nLagain:\n    mov x10,x19\n    ldr x9,[x10,#8]",
        )
        .replace("    blr x9", "    blr x9\n    cbnz x0,Lagain");
    let d = signature_case(&source, "_use");
    let c = &d.call_inputs[1];
    assert!(
        c.target.is_none() && !c.partial && c.candidates.len() == 1,
        "{}",
        d.pseudocode
    );
    for bad in [
        source.replace("cbnz x0", "mov x19,x0\n cbnz x0"),
        source.replace("mov x10,x19", "mov w10,w19"),
        source.replace("mov x19,x0", "cbz x8,Lagain\n mov x19,x0"),
    ] {
        let d = signature_case(&bad, "_use");
        assert!(d.call_inputs[1].candidates.is_empty(), "{}", d.pseudocode);
    }
}

#[test]
fn candidate_reads_cross_tail_wrappers_but_require_complete_coverage() {
    let src = INSTALLED.replace(
        "    add x0,x0,#1",
        "    b _worker\n.globl _worker\n_worker:\n    add x0,x0,#1",
    );
    let d = signature_case(&src, "_use");
    let c = &d.call_inputs[1];
    assert!(
        c.target.is_none() && !c.partial && c.candidates.len() == 1,
        "{}",
        d.pseudocode
    );
    for bad in [
        src.replace("add x0,x0,#1", "add x0,x0,x1"),
        src.replace("add x0,x0,#1", "br x0"),
        src.replace("add x0,x0,#1", "b _method"),
    ] {
        let d = signature_case(&bad, "_use");
        assert!(d.call_inputs[1].partial, "{}", d.pseudocode);
    }
}

#[test]
fn paired_slice_requires_common_origin_and_exact_bytes() {
    let src = r#"
.text
.globl _invoke
_invoke:
    stp x29,x30,[sp,#-16]!
    mov x29,sp
    ldp x0,x8,[x0]
    ldr x9,[x8,#24]
    adrp x1,_chars@PAGE
    add x1,x1,_chars@PAGEOFF
    mov w2,#3
    blr x9
    ldp x29,x30,[sp],#16
    ret
.globl _outer
_outer:
    ldr x0,[x0]
    b _invoke
.section __TEXT,__const
_chars:
    .ascii "abc"
"#;
    let d = signature_case(src, "_invoke");
    let c = &d.call_inputs[0];
    assert!(
        !c.partial && c.target.is_none() && c.arguments.as_ref().unwrap().len() == 3,
        "{}",
        d.pseudocode
    );
    let outer = signature_case(src, "_outer");
    assert!(!outer.call_inputs[0].partial, "{}", outer.pseudocode);
    for bad in [
        src.replace("ldp x0,x8,[x0]", "ldr x0,[x0]\n ldr x8,[x3,#8]"),
        src.replace("ldr x9,[x8,#24]", "mov x8,x1\n ldr x9,[x8,#24]"),
        src.replace("mov w2,#3", "mov w2,#3\n mov x0,x1"),
        src.replace("mov w2,#3", "mov w2,#3\n mov x3,#4"),
        src.replace("mov w2,#3", "mov w2,#128"),
    ] {
        let d = signature_case(&bad, "_invoke");
        assert!(d.call_inputs[0].partial, "{bad} {}", d.pseudocode);
        assert!(signature_case(&bad, "_outer").call_inputs[0].partial);
    }
}

#[test]
fn receiver_setup_excludes_only_stores_before_the_call_boundary() {
    let src = r#"
.text
.globl _reset
_reset:
    mov x0,#1
    ret
.globl _adapter
_adapter:
    ldp x8,x9,[x0]
    ldr x3,[x9,#24]
    mov x0,x8
    br x3
.globl _witness
_witness:
    stp x29,x30,[sp,#-16]!
    bl _reset
    mov x0,#10
    mov x1,#20
    mov x2,#30
    bl _adapter
    ldp x29,x30,[sp],#16
    ret
.globl _invoke
_invoke:
    sub sp,sp,#32
    stp x19,x30,[sp,#16]
    mov x19,sp
    str x0,[x19]
    bl _reset
    mov x0,#12
    mov x1,#22
    mov x2,#32
    bl _adapter
    ldp x19,x30,[sp,#16]
    add sp,sp,#32
    ret
"#;
    let d = signature_case(src, "_invoke");
    let c = d.call_inputs.last().unwrap();
    assert!(
        !c.partial && c.arguments.as_ref().unwrap().len() == 3,
        "{}",
        d.pseudocode
    );
    for bad in [
        src.replace("mov x0,#12", "str x0,[x19]\n mov x0,#12"),
        src.replace(
            "mov x0,#12",
            "cbz x0,Lskip\n str x0,[x19]\nLskip:\n mov x0,#12",
        ),
    ] {
        let d = signature_case(&bad, "_invoke");
        assert!(d.call_inputs.last().unwrap().partial, "{}", d.pseudocode);
    }
}

#[test]
fn deep_receiver_paths_are_invocation_specific() {
    let src = NESTED_CALLBACK
        .replace("    br x9", "    ldr x9,[x9,#8]\n    br x9")
        .replace(
            "str x9,[sp,#32]",
            "str x9,[sp,#16]\n    add x11,sp,#8\n    str x11,[sp,#32]",
        );
    for (extra, expected) in [
        ("", true),
        ("strb w1,[sp,#19]", false),
        ("strb w1,[sp,#34]", false),
        ("str x2,[sp,#8]", false),
    ] {
        let input = src.replace("    mov x0,sp", &format!("    {extra}\n    mov x0,sp"));
        let bytes = compile(&input, "arm64");
        let image = Image::parse(&bytes).unwrap();
        let s = Session::new(&image).unwrap();
        let a = |n| s.resolve(Some(n)).unwrap();
        let root = s.decompile(a("_construct")).unwrap();
        let trace = s.trace(a("_construct"), 8, 48, false).unwrap();
        let resolved = trace
            .edges
            .iter()
            .any(|e| e.inferred && e.caller == a("_invoke") && e.target == Some(a("_method")));
        assert_eq!(resolved, expected, "{extra}");
        assert_eq!(
            !root.call_inputs[0].partial, expected,
            "{}",
            root.pseudocode
        );
        assert!(
            s.graph(a("_invoke"))
                .unwrap()
                .calls
                .iter()
                .all(|c| c.target.is_none())
        );
    }
}

#[test]
fn mutually_recursive_callbacks_require_stable_receiver_evidence() {
    let src = r#"
.text
.globl _leaf
_leaf:
    add x0,x1,x3
    ret
.globl _first
_first:
    cbz x1,Ldone
    sub x1,x1,#1
    b _second
Ldone:
    br x0
.globl _second
_second:
    b _first
.globl _root
_root:
    adrp x0,_leaf@PAGE
    add x0,x0,_leaf@PAGEOFF
    b _first
"#;
    let d = signature_case(src, "_root");
    let site = &d.call_inputs[0];
    // Recursive callers still need the generic open signature. Only this
    // invocation has evidence for the extra live register.
    assert!(
        site.partial && site.site_evidence.is_some(),
        "{}",
        d.pseudocode
    );
    assert_eq!(
        site.arguments
            .iter()
            .flatten()
            .map(|a| a.register)
            .collect::<Vec<_>>(),
        ["x0", "x1", "x3"]
    );
    let changed = src.replace("_second:\n    b", "_second:\n    mov x0,x4\n    b");
    let d = signature_case(&changed, "_root");
    assert!(
        d.call_inputs[0].partial && d.call_inputs[0].site_evidence.is_none(),
        "{}",
        d.pseudocode
    );
}

#[test]
fn entry_closure_requires_the_same_slot_and_zero_input_body() {
    let source = r#"
.text
.globl _main, _method, _shim, _target
_main:
    sub sp,sp,#32
    stp x29,x30,[sp,#16]
    add x29,sp,#16
    adrp x8,_target@PAGE
    add x8,x8,_target@PAGEOFF
    str x8,[sp,#8]
    adrp x1,_table@PAGE
    add x1,x1,_table@PAGEOFF
    add x0,sp,#8
    bl _consume
    ldp x29,x30,[sp,#16]
    add sp,sp,#32
    ret
_consume:
    mov w0,#0
    ret
_target:
    mov w0,#7
    ret
_method:
    stp x29,x30,[sp,#-16]!
    mov x29,sp
    ldr x0,[x0]
    bl _shim
    mov w0,#0
    ldp x29,x30,[sp],#16
    ret
_shim:
    stp x29,x30,[sp,#-16]!
    mov x29,sp
    blr x0
    ldp x29,x30,[sp],#16
    ret
.section __DATA_CONST,__const
.p2align 3
_table:
    .quad 0,8,8,_method,_method,_method
"#;
    let tmp = tempfile::tempdir().unwrap();
    let asm = tmp.path().join("closure.s");
    let bin = tmp.path().join("closure");
    for (src, accept) in [
        (source.to_owned(), true),
        (source.replace("mov w0,#7", "mov w0,w1"), false),
        (source.replace("add x0,sp,#8", "add x0,sp,#0"), false),
        (
            source.replace("_method,_method,_method", "_method,_target,_method"),
            false,
        ),
    ] {
        fs::write(&asm, src).unwrap();
        assert!(
            Command::new("cc")
                .args(["-arch", "arm64", "-Wl,-no_deduplicate"])
                .arg(&asm)
                .arg("-o")
                .arg(&bin)
                .status()
                .unwrap()
                .success()
        );
        let bytes = fs::read(&bin).unwrap();
        let image = Image::parse(&bytes).unwrap();
        let s = Session::new(&image).unwrap();
        for name in ["_shim", "_method"] {
            let d = s.decompile(s.resolve(Some(name)).unwrap()).unwrap();
            let site = &d.call_inputs[0];
            assert_eq!(!site.partial, accept, "{}", d.pseudocode);
            if accept && name == "_shim" {
                assert!(site.target.is_none());
                assert_eq!(site.candidates, [s.resolve(Some("_target")).unwrap()]);
                assert!(site.arguments.as_ref().unwrap().is_empty());
            }
        }
    }
}

#[test]
fn virtual_tail_requires_the_same_slot_and_balanced_frame() {
    let source = r#".text
.globl _visit
_visit:
    stp x20,x19,[sp,#-32]!
    stp x29,x30,[sp,#16]
    add x29,sp,#16
    cbz x1,Ltail
    ldr x8,[x0]
    ldr x8,[x8,#8]
    mov x19,x0
    mov x20,x1
    blr x8
    add x1,x0,x20
    mov x0,x19
Ltail:
    ldr x8,[x0]
    ldr x2,[x8,#8]
    ldp x29,x30,[sp,#16]
    ldp x20,x19,[sp],#32
    br x2
"#;
    let d = signature_case(source, "_visit");
    assert!(
        d.graph
            .calls
            .iter()
            .any(|s| s.tail && s.inferred && s.target.is_none()),
        "{}",
        d.pseudocode
    );
    assert!(
        d.ssa.is_some()
            && d.pseudocode.contains("tail ")
            && !d.pseudocode.contains("indirect_jump"),
        "{}",
        d.pseudocode
    );
    let caller = r#"
.globl _invoke
_invoke:
    sub sp,sp,#32
    stp x29,x30,[sp,#16]
    add x29,sp,#16
    adrp x8,_table@PAGE
    add x8,x8,_table@PAGEOFF
    str x8,[sp,#8]
    mov x1,x0
    add x0,sp,#8
    bl _visit
    ldp x29,x30,[sp,#16]
    add sp,sp,#32
    ret
.globl _method
_method:
    add x0,x1,#3
    ret
.section __DATA_CONST,__const
.p2align 3
_table:
    .quad 0,_method
"#;
    let linked = format!("{source}{caller}")
        .replace("[x8,#8]", "[x8]")
        .replace(".quad 0,_method", ".quad _method");
    let d = signature_case(&linked, "_visit");
    assert_eq!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
    assert!(d.call_inputs.iter().all(|s| s.target.is_none()
        && s.candidates.len() == 1
        && s.arguments.as_ref().is_some_and(|a| a.len() == 2)));
    assert_eq!(
        d.pseudocode.matches("->vtable->slot_0").count(),
        2,
        "{}",
        d.pseudocode
    );
    assert_eq!(
        d.ssa.as_ref().unwrap().result,
        Type::Bits(64),
        "{}",
        d.pseudocode
    );
    assert!(
        d.call_inputs
            .iter()
            .all(|s| s.virtual_result == Some(Type::Bits(64)))
    );
    assert!(d.call_inputs.iter().all(|s| s.target.is_none()));
    let different = caller
        .replace("_invoke", "_invoke2")
        .replace("_table", "_table2")
        .replace("_method", "_method2")
        .replace(".quad 0,_method2", ".quad _method2")
        .replace("add x0,x1,#3", "add w0,w1,#3");
    let mixed = signature_case(&format!("{linked}\n.text\n{different}"), "_visit");
    assert!(
        mixed
            .call_inputs
            .iter()
            .all(|s| s.candidates.len() == 2 && s.virtual_result.is_none()),
        "{}",
        mixed.pseudocode
    );
    assert!(
        !mixed.pseudocode.contains("object_"),
        "{}",
        mixed.pseudocode
    );
    let matching = different.replace("add w0,w1,#3", "add x0,x1,#6");
    let shared = signature_case(&format!("{linked}\n.text\n{matching}"), "_visit");
    assert!(
        shared
            .call_inputs
            .iter()
            .all(|s| s.candidates.len() == 2 && s.virtual_result == Some(Type::Bits(64))),
        "{}",
        shared.pseudocode
    );
    assert!(
        !shared.pseudocode.contains("object_"),
        "{}",
        shared.pseudocode
    );
    assert_eq!(shared.ssa.as_ref().unwrap().result, Type::Bits(64));
    let saved = linked
        .replace(
            "cbz x1,Ltail",
            "mov x19,x0\n    mov x20,x1\n    cbz x1,Ltail",
        )
        .replace("ldr x8,[x0]", "ldr x8,[x19]")
        .replace(
            "mov x19,x0\n    mov x20,x1\n    blr x8",
            "mov x0,x19\n    mov x1,x20\n    blr x8",
        )
        .replace("ldr x2,[x8]", "ldr x2,[x8]\n    mov x0,x19");
    let compact = signature_case(&saved, "_visit");
    assert_eq!(compact.rendering, Rendering::Ssa, "{}", compact.pseudocode);
    let other = signature_case(
        &saved.replace("ldr x2,[x8]\n    mov x0,x19", "ldr x2,[x8]\n    mov x0,x20"),
        "_visit",
    );
    assert!(!other.graph.calls.iter().any(|s| s.tail));
    let mismatch = signature_case(&linked.replace("add x0,x1,#3", "add x0,x1,x2"), "_visit");
    assert!(mismatch.call_inputs.iter().any(|s| s.partial));
    for bad in [
        source.replace("ldr x2,[x8,#8]", "ldr x2,[x8,#16]"),
        source.replace("sp],#32", "sp],#16"),
        source.replace("br x2", "mov x2,x0\n    br x2"),
        source.replace("ldr x2,[x8,#8]", "ldr x2,[x1,#8]"),
    ] {
        let d = signature_case(&bad, "_visit");
        assert!(!d.graph.calls.iter().any(|c| c.tail), "{}", d.pseudocode);
    }
}

#[test]
fn wrapper_supplies_its_own_callback_before_forwarding() {
    let src = format!(
        "{SPILLED_CALLBACK}\n.globl _outer\n_outer:\n    mov x1,x0\n    mov x2,#7\n    b _run\n"
    );
    let d = signature_case(&src, "_outer");
    let c = &d.call_inputs[0];
    assert!(!c.partial, "{}", d.pseudocode);
    assert!(
        c.arguments
            .as_ref()
            .unwrap()
            .iter()
            .map(|a| a.register)
            .eq(["x1", "x2"])
    );
    let unknown = src.replace("adrp x0,_add@PAGE\n    add x0,x0,_add@PAGEOFF", "nop");
    let d = signature_case(&unknown, "_outer");
    assert!(d.call_inputs[0].partial, "{}", d.pseudocode);
}

#[test]
fn default_callback_requires_both_the_selector_and_the_pair_setup() {
    let code = r#"
.text
.globl _visit
_visit:
 stp x29,x30,[sp,#-16]!
 mov x29,sp
 adrp x9,_default@PAGE
 add x9,x9,_default@PAGEOFF
 cmp x8,#0
 csel x9,x9,x8,eq
 ldp x8,x1,[x0]
 mov x0,x8
 blr x9
 ldp x29,x30,[sp],#16
 ret
.globl _default
_default:
 add x0,x0,x1
 ret
"#;
    let d = signature_case(code, "_visit");
    assert!(
        d.call_inputs[0].target.is_none()
            && d.call_inputs[0]
                .arguments
                .as_ref()
                .is_some_and(|a| a.len() == 2),
        "{}",
        d.pseudocode
    );
    for bad in [
        code.replace("x0,x1", "x0,x2"),
        code.replace("cmp x8,#0", "cmp x8,#1"),
    ] {
        let d = signature_case(&bad, "_visit");
        assert!(d.call_inputs[0].partial, "{}", d.pseudocode);
    }
}

#[test]
fn packed_release_requires_free_and_consistent_record_offsets() {
    let code = r#"
.text
.globl _release
_release:
 stp x19,x30,[sp,#-16]!
 mov x19,x0
 bl _invoke
 mov x0,x19
 ldp x19,x30,[sp],#16
 b _free
.globl _invoke
_invoke:
 ldp x1,x2,[x0,#8]
 ldr x8,[x0]
 mov x0,x8
 br x2
"#;
    let d = signature_case(code, "_release");
    assert!(!d.call_inputs[0].partial, "{}", d.pseudocode);
    for bad in [
        code.replace("_free", "_puts"),
        code.replace("[x0,#8]", "[x0,#16]"),
    ] {
        let d = signature_case(&bad, "_release");
        assert!(d.call_inputs[0].partial, "{}", d.pseudocode);
    }
}

#[test]
fn tag_copy_summary_requires_complete_local_arms() {
    let src = r#"
.text
.globl _wrapper
_wrapper:
 b _copy_record
.globl _copy_record
_copy_record:
 ldr x8,[x1]
 adrp x9,Lcases@PAGE
 add x9,x9,Lcases@PAGEOFF
 adr x10,Lstart
 ldrb w11,[x9,x8]
 add x10,x10,x11,lsl #2
 br x10
Lstart:
 str x8,[x0]
 ret
 ldr x9,[x1,#8]
 stp x8,x9,[x0]
 ret
 ldrb w9,[x1,#8]
 strb w9,[x0,#8]
 str x8,[x0]
 ret
.globl _next
_next:
 ret
.section __TEXT,__const
Lcases:
 .byte 0,2,5,255
"#;
    let d = signature_case(src, "_wrapper");
    assert_eq!(
        d.call_inputs[0].arguments.as_ref().unwrap().len(),
        2,
        "{}",
        d.pseudocode
    );
    assert!(!d.call_inputs[0].partial);
    for bad in [
        src.replace("0,2,5,255", "0,2,2,255"),
        src.replace("strb w9", "strb w3"),
    ] {
        let d = signature_case(&bad, "_wrapper");
        assert!(d.call_inputs[0].partial, "{}", d.pseudocode);
    }
}
